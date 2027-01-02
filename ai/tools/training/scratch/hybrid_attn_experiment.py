#!/usr/bin/env python3
"""O(1) KV-cache hybrid attention proxy: Gated Linear Attention + periodic full GQA vs pure GQA.

Tests whether replacing most attention layers in our from-scratch small Llama (`S2-scratch` proxy)
with O(1)-state Gated Linear Attention (GLA; data-dependent decay gate + associative state
`S_t = g_t * S_{t-1} + k_t v_t^T`) while keeping periodic full GQA layers (e.g. 2:1 or 3:1)
preserves held-out language-modelling quality while cutting KV-cache RAM by 3-4x.

Usage:
    python3 tools/training/scratch/hybrid_attn_experiment.py \
        --manifest ~/obuntu-models/engram-proxy/shards16k/manifest.json \
        --out ~/obuntu-models/hybrid-attn-proxy \
        --seeds 0,1
"""
from __future__ import annotations

import argparse
import json
import math
import pathlib
import sys
import time
from typing import Any

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import growth_experiment as GE  # noqa: E402
import token_loader as TL  # noqa: E402
from wsd import WSD  # noqa: E402

ALL_ARMS = (
    "full-gqa",
    "hybrid-2to1",
    "hybrid-2to1-engram",
    "hybrid-falcon1a",
    "hybrid-falcon3a",
    "hybrid-falcon1",
)


def kv_cache_bytes(
    *,
    n_full_layers: int,
    n_linear_layers: int,
    heads: int,
    kv_heads: int,
    head_dim: int,
    seq_len: int,
    kv_bytes_per_elem: int = 1,
    state_bytes_per_elem: int = 2,
) -> dict[str, Any]:
    """Compare growing O(L) KV cache bytes on full GQA layers vs constant O(1) recurrent state on linear layers."""
    full_bytes = n_full_layers * 2 * kv_heads * head_dim * seq_len * kv_bytes_per_elem
    # Recurrent state per linear layer: [heads, head_dim, head_dim] (independent of seq_len!)
    linear_bytes = n_linear_layers * heads * head_dim * head_dim * state_bytes_per_elem
    total = full_bytes + linear_bytes
    pure_full = (n_full_layers + n_linear_layers) * 2 * kv_heads * head_dim * seq_len * kv_bytes_per_elem
    return {
        "seq_len": seq_len,
        "full_kv_bytes": full_bytes,
        "linear_state_bytes": linear_bytes,
        "total_cache_bytes": total,
        "pure_gqa_bytes": pure_full,
        "compression_ratio": round(pure_full / max(1, total), 2),
    }


def linear_layer_indices(total_layers: int, full_every: int = 3) -> tuple[int, ...]:
    """Keep every `full_every`-th layer (1-indexed) as full GQA; convert all others to GLA.
    For 6 layers with `full_every=3`: linear = (0, 1, 3, 4), full GQA = (2, 5)."""
    if full_every < 1:
        raise ValueError("full_every must be >= 1")
    return tuple(i for i in range(total_layers) if (i + 1) % full_every != 0)


def _build_torch_classes():
    import torch
    import torch.nn as nn
    import torch.nn.functional as F

    class GatedLinearAttention(nn.Module):
        """Drop-in O(1)-state Gated Linear Attention replacing `LlamaAttention` on linear layers.

        Parallel training form over a sequence of length T (exact match to recurrent O(1) inference):
            S_t = g_t * S_{t-1} + phi(k_t)^T v_t
            y_t = phi(q_t) S_t
        where `g_t = sigmoid(W_g x_t)` is a per-head scalar forget gate in (0, 1) and
        `phi(z) = silu(z)` normalised per head for numerical stability.
        """

        def __init__(self, hidden_size: int, num_heads: int, eps: float = 1e-5):
            super().__init__()
            if hidden_size % num_heads != 0:
                raise ValueError(f"hidden_size={hidden_size} not divisible by num_heads={num_heads}")
            self.hidden_size = hidden_size
            self.num_heads = num_heads
            self.head_dim = hidden_size // num_heads
            self.q_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            self.k_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            self.v_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            self.g_proj = nn.Linear(hidden_size, num_heads, bias=True)
            self.o_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            self.out_norm_w = nn.Parameter(torch.ones(self.head_dim))
            self.eps = eps
            # Bias forget gate toward retention (~0.9) at init so long dependencies start open
            nn.init.zeros_(self.g_proj.weight)
            nn.init.constant_(self.g_proj.bias, 2.2)

        def forward(self, hidden_states: torch.Tensor, **_kwargs):
            bsz, seqlen, _ = hidden_states.shape
            q = self.q_proj(hidden_states).view(bsz, seqlen, self.num_heads, self.head_dim).transpose(1, 2)
            k = self.k_proj(hidden_states).view(bsz, seqlen, self.num_heads, self.head_dim).transpose(1, 2)
            v = self.v_proj(hidden_states).view(bsz, seqlen, self.num_heads, self.head_dim).transpose(1, 2)

            # Bounded feature map (L2-normalised SiLU) keeps recurrent state norms well-behaved
            q = F.normalize(F.silu(q.float()), dim=-1)
            k = F.normalize(F.silu(k.float()), dim=-1)
            vf = v.float()

            # Per-head log forget gate: log(sigmoid(g)) <= 0
            log_g = F.logsigmoid(self.g_proj(hidden_states).float()).transpose(1, 2)  # [B, H, T]
            csum = torch.cumsum(log_g, dim=-1)  # [B, H, T]
            # Causal decay matrix D[i, j] = exp(csum[i] - csum[j]) for j <= i, else 0
            diff = csum.unsqueeze(-1) - csum.unsqueeze(-2)  # [B, H, T, T]
            causal = torch.tril(torch.ones((seqlen, seqlen), device=hidden_states.device, dtype=torch.bool))
            decay = torch.where(causal, torch.exp(diff.clamp(max=0.0)), torch.zeros_like(diff))

            attn = torch.matmul(q, k.transpose(-1, -2)) * decay
            y = torch.matmul(attn, vf)  # [B, H, T, D]
            # Per-head RMSNorm before output projection (standard in GLA / Gated DeltaNet)
            rms = torch.rsqrt(y.pow(2).mean(dim=-1, keepdim=True) + self.eps)
            y = (y * rms * self.out_norm_w.float()).to(hidden_states.dtype)
            y = y.transpose(1, 2).contiguous().view(bsz, seqlen, self.hidden_size)
            return self.o_proj(y), None

    def _qk_rms_norm(u: torch.Tensor, eps: float = 1e-6) -> torch.Tensor:
        """Falcon §4.1 QK-RMSNorm: keeps coordinate magnitudes O(1) and ||u||_2^2 ~ d_head."""
        return u * torch.rsqrt(u.pow(2).mean(dim=-1, keepdim=True) + eps)

    def _shift_write_features(k: torch.Tensor) -> torch.Tensor:
        """Falcon §3 next-latent alignment: x_1 = 0, x_t = phi(k_{t-1}) for t >= 2."""
        zeros = torch.zeros_like(k[:, :, :1, :])
        if k.size(2) <= 1:
            return zeros
        return torch.cat([zeros, k[:, :, :-1, :]], dim=2)

    class _FalconBase(nn.Module):
        """Shared projections, QK-RMSNorm, next-latent alignment, and scale-coupled ridge gates
        for Falcon Fast Weight Attention (Zhang et al., arXiv:2608.27763)."""

        def __init__(
            self,
            hidden_size: int,
            num_heads: int,
            *,
            eps: float = 1e-5,
            decay_floor: float = 1e-4,
        ):
            super().__init__()
            if hidden_size % num_heads != 0:
                raise ValueError(f"hidden_size={hidden_size} not divisible by num_heads={num_heads}")
            self.hidden_size = hidden_size
            self.num_heads = num_heads
            self.head_dim = hidden_size // num_heads
            self.eps = eps
            self.decay_floor = decay_floor

            self.q_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            self.k_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            self.v_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            # Context-conditioned plasticity gain beta_t in (0, 2) and dimensionless base ridge lambda_bar_t >= 0
            self.beta_proj = nn.Linear(hidden_size, num_heads, bias=True)
            self.lambda_proj = nn.Linear(hidden_size, num_heads, bias=True)
            self.o_proj = nn.Linear(hidden_size, hidden_size, bias=False)
            self.out_norm_w = nn.Parameter(torch.ones(self.head_dim))

            # Init beta ~ 1.0 (sigmoid(0)*2 = 1.0), base ridge small (~0.05) so early memory retention is open
            nn.init.zeros_(self.beta_proj.weight)
            nn.init.zeros_(self.beta_proj.bias)
            nn.init.zeros_(self.lambda_proj.weight)
            nn.init.constant_(self.lambda_proj.bias, -3.0)

        def _project_qkv_gates(self, hidden_states: torch.Tensor):
            bsz, seqlen, _ = hidden_states.shape
            q = self.q_proj(hidden_states).view(bsz, seqlen, self.num_heads, self.head_dim).transpose(1, 2).float()
            k = self.k_proj(hidden_states).view(bsz, seqlen, self.num_heads, self.head_dim).transpose(1, 2).float()
            v = self.v_proj(hidden_states).view(bsz, seqlen, self.num_heads, self.head_dim).transpose(1, 2).float()
            # Falcon §4.1 QK-RMSNorm on SiLU features (matches Falcon-1.3 / 1A.3 / 3A.3 stability)
            qf = _qk_rms_norm(F.silu(q))
            kf = _qk_rms_norm(F.silu(k))
            xf = _shift_write_features(kf)  # [B, H, T, D], x[:, :, 0] == 0
            beta = 2.0 * torch.sigmoid(self.beta_proj(hidden_states).float()).transpose(1, 2)  # [B, H, T] in (0, 2)
            lam_bar = F.softplus(self.lambda_proj(hidden_states).float()).transpose(1, 2)      # [B, H, T] >= 0
            return qf, xf, v, beta, lam_bar

        def _finalize(self, y: torch.Tensor, dtype: torch.dtype) -> torch.Tensor:
            bsz, _, seqlen, _ = y.shape
            rms = torch.rsqrt(y.pow(2).mean(dim=-1, keepdim=True) + self.eps)
            y = (y * rms * self.out_norm_w.float()).to(dtype)
            y = y.transpose(1, 2).contiguous().view(bsz, seqlen, self.hidden_size)
            return self.o_proj(y)

        def _compute_step_and_decay(
            self,
            energy: torch.Tensor,
            beta: torch.Tensor,
            lam_bar: torch.Tensor,
        ) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
            """Scale-coupled positive-decay ridge parameterization (Falcon §4.1 / §4.3 / §4.5).
            Imposes boundary sentinel eta_0 = 0, alpha_0 = 0, log_gamma_0 = 0."""
            lam = lam_bar * energy.detach()
            eta = beta / (energy + lam + self.eps)
            # Boundary sentinel t = 0: no causal pair (x_0 = 0), so update is a strict no-op
            mask = torch.ones_like(eta)
            mask[:, :, 0] = 0.0
            eta = eta * mask
            alpha = (eta * lam).clamp(max=1.0 - self.decay_floor)
            log_gamma = torch.log1p(-alpha)
            gamma = torch.exp(log_gamma)
            return eta, gamma, log_gamma

    class Falcon1AAttention(_FalconBase):
        """Falcon-1A (arXiv:2608.27763 §4.3, Fig. 7): Next-latent scalar inner-product fast weight attention.

        Recurrent O(1)-state update:
            x_t = phi(k_{t-1})  (x_1 = 0, eta_1 = 0)
            S_t = gamma_t S_{t-1} + eta_t x_t v_t^T
            o_t = S_t^T q_t
        """

        def forward_recurrent(self, hidden_states: torch.Tensor) -> torch.Tensor:
            bsz, seqlen, _ = hidden_states.shape
            qf, xf, vf, beta, lam_bar = self._project_qkv_gates(hidden_states)
            energy = xf.pow(2).sum(dim=-1)
            eta, gamma, _ = self._compute_step_and_decay(energy, beta, lam_bar)
            state = xf.new_zeros((bsz, self.num_heads, self.head_dim, self.head_dim))
            outs = []
            for t in range(seqlen):
                g_t = gamma[:, :, t].unsqueeze(-1).unsqueeze(-1)
                e_t = eta[:, :, t].unsqueeze(-1).unsqueeze(-1)
                x_t = xf[:, :, t, :]
                v_t = vf[:, :, t, :]
                state = g_t * state + e_t * torch.einsum("bhd,bhv->bhdv", x_t, v_t)
                o_t = torch.einsum("bhd,bhdv->bhv", qf[:, :, t, :], state)
                outs.append(o_t)
            y = torch.stack(outs, dim=2)
            return self._finalize(y, hidden_states.dtype)

        def forward(self, hidden_states: torch.Tensor, **_kwargs):
            _, seqlen, _ = hidden_states.shape
            qf, xf, vf, beta, lam_bar = self._project_qkv_gates(hidden_states)
            energy = xf.pow(2).sum(dim=-1)  # [B, H, T]
            eta, _, log_gamma = self._compute_step_and_decay(energy, beta, lam_bar)
            csum = torch.cumsum(log_gamma, dim=-1)
            diff = csum.unsqueeze(-1) - csum.unsqueeze(-2)  # [B, H, T, T]
            causal = torch.tril(torch.ones((seqlen, seqlen), device=hidden_states.device, dtype=torch.bool))
            decay = torch.where(causal, torch.exp(diff.clamp(max=0.0)), torch.zeros_like(diff))
            mask = decay * eta.unsqueeze(-2)  # M[t, j] = eta_j * prod_{r=j+1}^t gamma_r
            attn = torch.matmul(qf, xf.transpose(-1, -2)) * mask
            y = torch.matmul(attn, vf)
            return self._finalize(y, hidden_states.dtype), None

    class Falcon3AAttention(_FalconBase):
        """Falcon-3A (arXiv:2608.27763 §4.5-4.6, Fig. 10, Alg. 4): Sliding-window mini-batch inner-product
        fast weight attention with exact masked-parallel training and O(1)+O(B) recurrent inference.

        Active window I_t = {j | max(1, t - B + 1) <= j <= t} (0-indexed), B_t = |I_t| <= B:
            S_t = gamma_t S_{t-1} + (eta_t / B_t) sum_{j in I_t} x_j v_j^T
            o_t = S_t^T q_t
        """

        def __init__(self, hidden_size: int, num_heads: int, *, window_size: int = 4, eps: float = 1e-5):
            super().__init__(hidden_size, num_heads, eps=eps)
            if window_size < 1:
                raise ValueError("window_size must be >= 1")
            self.window_size = int(window_size)

        def _window_operator(self, seqlen: int, device: torch.device, dtype: torch.dtype) -> torch.Tensor:
            """B-banded window average matrix A[s, j] = 1/B_s for j in I_s (s >= 1, j >= 1), else 0."""
            idx = torch.arange(seqlen, device=device)
            s = idx.unsqueeze(1)  # [T, 1]
            j = idx.unsqueeze(0)  # [1, T]
            valid = (s >= 1) & (j >= 1) & (j <= s) & (j >= s - self.window_size + 1)
            counts = valid.sum(dim=-1, keepdim=True).clamp(min=1).to(dtype)
            return valid.to(dtype) / counts

        def forward_recurrent(self, hidden_states: torch.Tensor) -> torch.Tensor:
            bsz, seqlen, _ = hidden_states.shape
            qf, xf, vf, beta, lam_bar = self._project_qkv_gates(hidden_states)
            win_op = self._window_operator(seqlen, hidden_states.device, xf.dtype)
            tok_e = xf.pow(2).sum(dim=-1)  # [B, H, T]
            win_e = torch.matmul(tok_e, win_op.transpose(0, 1))
            eta, gamma, _ = self._compute_step_and_decay(win_e, beta, lam_bar)
            state = xf.new_zeros((bsz, self.num_heads, self.head_dim, self.head_dim))
            outs = []
            for t in range(seqlen):
                if t >= 1:
                    j0 = max(1, t - self.window_size + 1)
                    bt = t - j0 + 1
                    n_bar = torch.einsum("bhwd,bhwv->bhdv", xf[:, :, j0 : t + 1, :], vf[:, :, j0 : t + 1, :]) / bt
                    g_t = gamma[:, :, t].unsqueeze(-1).unsqueeze(-1)
                    e_t = eta[:, :, t].unsqueeze(-1).unsqueeze(-1)
                    state = g_t * state + e_t * n_bar
                o_t = torch.einsum("bhd,bhdv->bhv", qf[:, :, t, :], state)
                outs.append(o_t)
            y = torch.stack(outs, dim=2)
            return self._finalize(y, hidden_states.dtype)

        def forward(self, hidden_states: torch.Tensor, **_kwargs):
            _, seqlen, _ = hidden_states.shape
            qf, xf, vf, beta, lam_bar = self._project_qkv_gates(hidden_states)
            win_op = self._window_operator(seqlen, hidden_states.device, xf.dtype)  # [T, T]
            tok_e = xf.pow(2).sum(dim=-1)  # [B, H, T]
            win_e = torch.matmul(tok_e, win_op.transpose(0, 1))  # E_bar_t^(B)
            eta, _, log_gamma = self._compute_step_and_decay(win_e, beta, lam_bar)
            csum = torch.cumsum(log_gamma, dim=-1)
            diff = csum.unsqueeze(-1) - csum.unsqueeze(-2)
            causal = torch.tril(torch.ones((seqlen, seqlen), device=hidden_states.device, dtype=torch.bool))
            decay = torch.where(causal, torch.exp(diff.clamp(max=0.0)), torch.zeros_like(diff))
            # Algorithm 4 §4.6: M = D @ Diag(eta) @ A
            mask = torch.matmul(decay * eta.unsqueeze(-2), win_op)
            attn = torch.matmul(qf, xf.transpose(-1, -2)) * mask
            y = torch.matmul(attn, vf)
            return self._finalize(y, hidden_states.dtype), None

    class Falcon1Attention(_FalconBase):
        """Falcon-1 (arXiv:2608.27763 §3.1/§4.2, Fig. 4, Alg. 1 scalar specialization):
        Next-latent NLMS ridge-regression (Delta-rule) fast weight attention with exact
        chunk-parallel WY / Gram triangular solve (`torch.linalg.solve_triangular`) and
        exact O(1)-state recurrent inference.

        Recurrent update:
            x_t = phi(k_{t-1})  (x_1 = 0, eta_1 = 0)
            r_t = v_t - S_{t-1}^T x_t
            S_t = gamma_t S_{t-1} + eta_t x_t r_t^T = (gamma_t I - eta_t x_t x_t^T) S_{t-1} + eta_t x_t v_t^T
            o_t = S_t^T q_t
        """

        def __init__(self, hidden_size: int, num_heads: int, *, chunk_size: int = 64, eps: float = 1e-5):
            super().__init__(hidden_size, num_heads, eps=eps)
            if chunk_size < 1:
                raise ValueError("chunk_size must be >= 1")
            self.chunk_size = int(chunk_size)

        def forward_recurrent(self, hidden_states: torch.Tensor) -> torch.Tensor:
            bsz, seqlen, _ = hidden_states.shape
            qf, xf, vf, beta, lam_bar = self._project_qkv_gates(hidden_states)
            energy = xf.pow(2).sum(dim=-1)
            eta, gamma, _ = self._compute_step_and_decay(energy, beta, lam_bar)
            state = xf.new_zeros((bsz, self.num_heads, self.head_dim, self.head_dim))
            outs = []
            for t in range(seqlen):
                g_t = gamma[:, :, t].unsqueeze(-1).unsqueeze(-1)
                e_t = eta[:, :, t].unsqueeze(-1).unsqueeze(-1)
                x_t = xf[:, :, t, :]
                v_t = vf[:, :, t, :]
                pred = torch.einsum("bhd,bhdv->bhv", x_t, state)
                res = v_t - pred
                state = g_t * state + e_t * torch.einsum("bhd,bhv->bhdv", x_t, res)
                o_t = torch.einsum("bhd,bhdv->bhv", qf[:, :, t, :], state)
                outs.append(o_t)
            y = torch.stack(outs, dim=2)
            return self._finalize(y, hidden_states.dtype)

        def forward(self, hidden_states: torch.Tensor, **_kwargs):
            bsz, seqlen, _ = hidden_states.shape
            qf, xf, vf, beta, lam_bar = self._project_qkv_gates(hidden_states)
            energy = xf.pow(2).sum(dim=-1)
            eta, _, log_gamma = self._compute_step_and_decay(energy, beta, lam_bar)

            # Overflow-free chunk-parallel WY/Gram form: every exponential has argument <= 0
            # (eliminates exp(-u_prev) FP32/BF16 overflow when decay accumulates across a chunk).
            state = xf.new_zeros((bsz, self.num_heads, self.head_dim, self.head_dim))
            out_chunks = []
            for start in range(0, seqlen, self.chunk_size):
                end = min(seqlen, start + self.chunk_size)
                c = end - start
                q_c = qf[:, :, start:end, :]          # [B, H, c, D]
                x_c = xf[:, :, start:end, :]          # [B, H, c, D]
                v_c = vf[:, :, start:end, :]          # [B, H, c, D]
                eta_c = eta[:, :, start:end]          # [B, H, c]
                lg_c = log_gamma[:, :, start:end]     # [B, H, c], <= 0

                u = torch.cumsum(lg_c, dim=-1)        # [B, H, c], u_i = sum_{r=0..i} log(gamma_r) <= 0
                u_prev = torch.cat([u.new_zeros((bsz, self.num_heads, 1)), u[:, :, :-1]], dim=-1)

                # Strict lower-triangular decay D_prev[i, j] = exp(u_{i-1} - u_j) for i > j (in (0, 1])
                tril_strict = torch.ones((c, c), device=hidden_states.device, dtype=torch.bool).tril(diagonal=-1)
                diff_prev = (u_prev.unsqueeze(-1) - u.unsqueeze(-2)).masked_fill(~tril_strict, 0.0)
                decay_prev = torch.exp(diff_prev) * tril_strict.to(u.dtype)

                gram = torch.matmul(x_c, x_c.transpose(-1, -2))            # [B, H, c, c]
                eye = torch.eye(c, device=hidden_states.device, dtype=u.dtype)
                L = eye + eta_c.unsqueeze(-1) * decay_prev * gram          # unit lower-triangular

                proj_hist = torch.exp(u_prev).unsqueeze(-1) * torch.matmul(x_c, state)
                rhs = eta_c.unsqueeze(-1) * (v_c - proj_hist)              # [B, H, c, D]
                # CUDA `triangular_solve_cuda` requires FP32 (unsupported for BFloat16 under autocast)
                b_mat = torch.linalg.solve_triangular(
                    L.float(), rhs.float(), upper=False, unitriangular=True
                ).to(u.dtype)

                # Causal readout decay D_out[i, j] = exp(u_i - u_j) for i >= j (in (0, 1])
                tril_inc = torch.ones((c, c), device=hidden_states.device, dtype=torch.bool).tril(diagonal=0)
                diff_out = (u.unsqueeze(-1) - u.unsqueeze(-2)).masked_fill(~tril_inc, 0.0)
                decay_out = torch.exp(diff_out) * tril_inc.to(u.dtype)
                q_x = torch.matmul(q_c, x_c.transpose(-1, -2)) * decay_out
                o_chunk = torch.exp(u).unsqueeze(-1) * torch.matmul(q_c, state) + torch.matmul(q_x, b_mat)
                out_chunks.append(o_chunk)

                # Propagate state to next chunk boundary (all exponents u_{c-1} - u_j <= 0)
                end_decay = torch.exp(u[:, :, -1:] - u)                    # [B, H, c]
                state = (
                    torch.exp(u[:, :, -1:]).unsqueeze(-1) * state
                    + torch.matmul((x_c * end_decay.unsqueeze(-1)).transpose(-1, -2), b_mat)
                )

            y = torch.cat(out_chunks, dim=2)
            return self._finalize(y, hidden_states.dtype), None

    def convert_llama_to_hybrid(
        lm,
        full_every: int = 3,
        *,
        kind: str = "gla",
        window_size: int = 4,
        chunk_size: int = 64,
    ) -> tuple[int, ...]:
        lin_idx = linear_layer_indices(len(lm.model.layers), full_every=full_every)
        d = int(lm.config.hidden_size)
        h = int(lm.config.num_attention_heads)
        eps = float(getattr(lm.config, "rms_norm_eps", 1e-5))
        for i in lin_idx:
            if kind == "gla":
                lm.model.layers[i].self_attn = GatedLinearAttention(d, h, eps=eps)
            elif kind == "falcon1a":
                lm.model.layers[i].self_attn = Falcon1AAttention(d, h, eps=eps)
            elif kind == "falcon3a":
                lm.model.layers[i].self_attn = Falcon3AAttention(d, h, window_size=window_size, eps=eps)
            elif kind == "falcon1":
                lm.model.layers[i].self_attn = Falcon1Attention(d, h, chunk_size=chunk_size, eps=eps)
            else:
                raise ValueError(f"Unknown linear attention kind: {kind!r}")
        return lin_idx

    return (
        GatedLinearAttention,
        Falcon1AAttention,
        Falcon3AAttention,
        Falcon1Attention,
        convert_llama_to_hybrid,
    )


def __getattr__(name: str):
    _exports = (
        "GatedLinearAttention",
        "Falcon1AAttention",
        "Falcon3AAttention",
        "Falcon1Attention",
        "convert_llama_to_hybrid",
    )
    if name in _exports:
        built = _build_torch_classes()
        for k, v in zip(_exports, built):
            globals()[k] = v
        return globals()[name]
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


def run_arm(
    arm: str,
    *,
    seed: int,
    manifest: pathlib.Path,
    val_batches: list[Any],
    vocab: int,
    eos_id: int,
    a: argparse.Namespace,
) -> dict[str, Any]:
    import torch
    import torch.nn.functional as F

    convert_fn = __getattr__("convert_llama_to_hybrid")
    cuda = torch.cuda.is_available() and a.device != "cpu"
    dev = torch.device("cuda" if cuda else "cpu")
    use_bf16 = cuda and torch.cuda.get_device_capability(dev)[0] >= 8
    amp_dtype = torch.bfloat16 if use_bf16 else torch.float16
    scaler = torch.amp.GradScaler("cuda", enabled=(cuda and not use_bf16))

    torch.manual_seed(seed)
    if cuda:
        torch.cuda.reset_peak_memory_stats(dev)

    lm = GE.build_llama(vocab, eos_id, a, a.small_layers)
    lin_idx: tuple[int, ...] = ()
    tab = None
    engram_table_params = 0
    if arm == "hybrid-2to1":
        lin_idx = convert_fn(lm, full_every=3, kind="gla")
        model = lm.to(dev)
        dense_params = list(model.parameters())
    elif arm == "hybrid-2to1-engram":
        import engram as E

        d = lm.config.hidden_size
        n_plain = E.llama_params(
            vocab, d, lm.config.intermediate_size, a.small_layers, a.heads, a.kv_heads,
        )
        e_layers = tuple(sorted({min(1, a.small_layers - 1), a.small_layers // 2}))
        head_dim = max(1, d // 16)
        rows = E.rows_for_table_params(2.0 * n_plain, len(e_layers), 3, 8, head_dim)
        ecfg = E.EngramConfig(
            hidden_size=d,
            token_map=tuple(range(vocab)),
            layers=e_layers,
            max_ngram=3,
            heads=8,
            head_dim=head_dim,
            rows_per_head=rows,
            pad_id=0,
            seed=seed,
            norm_eps=1e-5,
        )
        ffn_eq = E.ffn_for_equal_flops(lm.config.intermediate_size, d, a.small_layers, ecfg.dense_params(), multiple=1)
        from transformers import LlamaConfig, LlamaForCausalLM

        lcfg = LlamaConfig(
            vocab_size=vocab,
            hidden_size=d,
            intermediate_size=ffn_eq,
            num_hidden_layers=a.small_layers,
            num_attention_heads=a.heads,
            num_key_value_heads=a.kv_heads,
            max_position_embeddings=max(2048, a.seq_len),
            rms_norm_eps=1e-5,
            rope_theta=10000.0,
            tie_word_embeddings=True,
            bos_token_id=1,
            eos_token_id=eos_id,
            pad_token_id=0,
        )
        lm_eq = LlamaForCausalLM(lcfg)
        lin_idx = convert_fn(lm_eq, full_every=3, kind="gla")
        model = E.EngramLlama(lm_eq, ecfg, host_table=False).to(dev)
        dense_params = model.dense_parameters()
        tab = E.TableAdam(model)
        engram_table_params = int(E.account(model)["table_params"])
    elif arm == "hybrid-falcon1a":
        lin_idx = convert_fn(lm, full_every=3, kind="falcon1a")
        model = lm.to(dev)
        dense_params = list(model.parameters())
    elif arm == "hybrid-falcon3a":
        lin_idx = convert_fn(lm, full_every=3, kind="falcon3a", window_size=4)
        model = lm.to(dev)
        dense_params = list(model.parameters())
    elif arm == "hybrid-falcon1":
        lin_idx = convert_fn(lm, full_every=3, kind="falcon1", chunk_size=64)
        model = lm.to(dev)
        dense_params = list(model.parameters())
    elif arm == "full-gqa":
        model = lm.to(dev)
        dense_params = list(model.parameters())
    else:
        raise ValueError(f"Unknown arm: {arm}")

    n_params = sum(p.numel() for p in dense_params)
    kv_4k = kv_cache_bytes(
        n_full_layers=a.small_layers - len(lin_idx),
        n_linear_layers=len(lin_idx),
        heads=a.heads,
        kv_heads=a.kv_heads,
        head_dim=a.d // a.heads,
        seq_len=4096,
    )
    val = [b.to(dev) for b in val_batches]

    def eval_val() -> float:
        was = model.training
        model.eval()
        tot = torch.zeros((), device=dev)
        with torch.no_grad():
            for x in val:
                with torch.amp.autocast(device_type=dev.type, dtype=amp_dtype, enabled=cuda):
                    lg = model(input_ids=x[:, :-1]).logits
                tot += F.cross_entropy(lg.float().reshape(-1, vocab), x[:, 1:].reshape(-1))
        model.train(was)
        return float(tot) / max(1, len(val))

    per_step = a.bs * a.seq_len
    total_tokens = a.steps * per_step
    warmup = max(per_step, int(round(total_tokens * 0.05)) // per_step * per_step)
    sched = WSD(a.peak_lr, total_tokens, warmup, decay_frac=0.1)
    opt = torch.optim.AdamW(
        [
            {"params": [p for p in dense_params if p.dim() >= 2], "weight_decay": 0.05},
            {"params": [p for p in dense_params if p.dim() < 2], "weight_decay": 0.0},
        ],
        lr=a.peak_lr, betas=(0.9, 0.95),
    )

    loader = TL.TokenLoader(manifest, a.seq_len, a.bs, seed=seed + 900, holdout_last=1)
    eval_points = {max(1, int(round(a.steps * f))) for f in (0.25, 0.5, 0.75, 1.0)}
    curve: list[dict[str, Any]] = []
    t0 = time.monotonic()
    model.train()
    for step in range(1, a.steps + 1):
        cur_lr = sched.lr_at((step - 1) * per_step)
        for g in opt.param_groups:
            g["lr"] = cur_lr
        x = torch.from_numpy(loader.next_batch()).to(dev)
        opt.zero_grad(set_to_none=True)
        if tab is not None:
            tab.zero_grad()
        with torch.amp.autocast(device_type=dev.type, dtype=amp_dtype, enabled=cuda):
            lg = model(input_ids=x[:, :-1]).logits
            loss = F.cross_entropy(lg.float().reshape(-1, vocab), x[:, 1:].reshape(-1))
        if scaler.is_enabled():
            scaler.scale(loss).backward()
            scaler.unscale_(opt)
            torch.nn.utils.clip_grad_norm_(dense_params, 1.0)
            scaler.step(opt)
            if tab is not None:
                tab.step(cur_lr * 5.0, scaler)
            scaler.update()
        else:
            loss.backward()
            torch.nn.utils.clip_grad_norm_(dense_params, 1.0)
            opt.step()
            if tab is not None:
                tab.step(cur_lr * 5.0)
        if step in eval_points:
            curve.append({"step": step, "tokens": step * per_step, "val_loss": round(eval_val(), 5)})

    if cuda:
        torch.cuda.synchronize(dev)
    elapsed = time.monotonic() - t0
    return {
        "arm": arm,
        "seed": seed,
        "params": n_params,
        "engram_table_params": engram_table_params,
        "linear_layers": list(lin_idx),
        "full_layers": a.small_layers - len(lin_idx),
        "kv_cache_4k": kv_4k,
        "tokens": total_tokens,
        "val_loss": curve[-1]["val_loss"],
        "seconds": round(elapsed, 2),
        "tokens_per_s": round(total_tokens / max(1e-6, elapsed)),
        "peak_gpu_mb": int(torch.cuda.max_memory_allocated(dev) / 2**20) if cuda else 0,
        "curve": curve,
    }


def format_report(results: list[dict[str, Any]]) -> str:
    by_arm: dict[str, list[dict[str, Any]]] = {}
    for r in results:
        by_arm.setdefault(r["arm"], []).append(r)
    base_by_seed = {r["seed"]: r["val_loss"] for r in by_arm.get("full-gqa", [])}
    lines = [
        "# O(1) KV-cache Hybrid Gated Linear Attention vs Full GQA proxy",
        "",
        "| arm | params | full/linear layers | 4k cache KB | cache compression | val loss | vs full-gqa | tok/s | sec |",
        "| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for arm in ALL_ARMS:
        rs = by_arm.get(arm)
        if not rs:
            continue
        kv = rs[0]["kv_cache_4k"]
        va = sum(x["val_loss"] for x in rs) / len(rs)
        diffs = [x["val_loss"] - base_by_seed[x["seed"]] for x in rs if x["seed"] in base_by_seed]
        vs = "-" if arm == "full-gqa" or not diffs else f"{sum(diffs)/len(diffs):+.4f}"
        fl = f"{rs[0]['full_layers']}/{len(rs[0]['linear_layers'])}"
        lines.append(
            f"| {arm} | {rs[0]['params']:,} | {fl} | {kv['total_cache_bytes']/1024:.1f} | "
            f"{kv['compression_ratio']:.2f}x | {va:.4f} | {vs} | "
            f"{sum(x['tokens_per_s'] for x in rs)/len(rs):.0f} | {sum(x['seconds'] for x in rs)/len(rs):.1f} |"
        )
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    import torch

    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--manifest", type=pathlib.Path, required=True)
    ap.add_argument("--out", type=pathlib.Path, required=True)
    ap.add_argument("--arms", default=",".join(ALL_ARMS))
    ap.add_argument("--seeds", default="0,1")
    ap.add_argument("--steps", type=int, default=1500)
    ap.add_argument("--device", default="cuda")
    GE.add_config(ap)
    a = ap.parse_args(argv)

    man = json.loads(a.manifest.read_text(encoding="utf-8"))
    vocab, eos_id = int(man["tokenizer"]["vocab_size"]), int(man["tokenizer"]["eos_id"])
    vl = TL.TokenLoader(a.manifest, a.seq_len, 32, seed=1, split="val", holdout_last=1)
    val_batches = [torch.from_numpy(vl.next_batch()) for _ in range(a.final_val_batches)]

    arms = [x.strip() for x in a.arms.split(",") if x.strip()]
    seeds = [int(x.strip()) for x in a.seeds.split(",") if x.strip()]
    a.out.mkdir(parents=True, exist_ok=True)
    results: list[dict[str, Any]] = []
    for seed in seeds:
        for arm in arms:
            res = run_arm(
                arm, seed=seed, manifest=a.manifest, val_batches=val_batches,
                vocab=vocab, eos_id=eos_id, a=a,
            )
            results.append(res)
            print(json.dumps({k: v for k, v in res.items() if k != "curve"}), flush=True)

    (a.out / "results.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    md = format_report(results)
    (a.out / "report.md").write_text(md, encoding="utf-8")
    print("\n" + md, flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

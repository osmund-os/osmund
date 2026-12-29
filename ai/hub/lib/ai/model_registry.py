"""Canonical OSmund Open-Weight Model Registry loader & tier planner (pure stdlib)."""
from __future__ import annotations

import json
import pathlib
from typing import Any

_THIS_FILE = pathlib.Path(__file__).resolve()
_AI_ROOT = _THIS_FILE.parents[3]
REGISTRY_PATH = _AI_ROOT / "docs/models/registry.json"

_TIER_RANK = {"ultra_low": 0, "cpu_standard": 1, "gpu_pro": 2}


def load_registry(path: pathlib.Path = REGISTRY_PATH) -> dict[str, Any]:
    return json.loads(path.read_text(encoding="utf-8"))


def get_model(name: str, *, registry: dict[str, Any] | None = None) -> dict[str, Any] | None:
    """Resolve a model entry by canonical `osmund-*` id or transitional `obuntu-*` legacy_id."""
    reg = registry if registry is not None else load_registry()
    q = (name or "").strip().lower()
    for m in reg.get("models", []):
        if m.get("id", "").lower() == q or m.get("legacy_id", "").lower() == q:
            return dict(m)
    return None


def models_for_tier(tier: str, *, registry: dict[str, Any] | None = None) -> list[dict[str, Any]]:
    """Return every model eligible for `tier` (`ultra_low`, `cpu_standard`, or `gpu_pro`)."""
    reg = registry if registry is not None else load_registry()
    rank = _TIER_RANK.get(tier, 0)
    return [dict(m) for m in reg.get("models", []) if _TIER_RANK.get(m.get("min_tier", "gpu_pro"), 2) <= rank]


def estimate_tier_footprint_mb(tier: str, *, registry: dict[str, Any] | None = None) -> float:
    return round(sum(float(m.get("runtime_size_mb", 0.0)) for m in models_for_tier(tier, registry=registry)), 2)
